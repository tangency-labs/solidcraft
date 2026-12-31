//! Up/Down step the number in a focused value field, and the mouse wheel steps the number in a
//! hovered field (optionally only with keyboard focus): one per press or wheel notch, ten
//! with Shift, a tenth with Alt (or the key `fine_step_key` chooses). Only a plain number steps, alone or with a unit after it ("20",
//! "20 mm", "2,5 mm", "45 deg", `3"`), and it keeps the unit and the decimal mark it is written
//! with; anything else (an expression such as `width / 2`, an empty field) is left as typed, and
//! Up/Down move its text cursor as before. Every expression field gets this through
//! `params_dialog::complete`, after its completions: while the completion list is open it keeps
//! the arrows (`expression_complete::begin_frame` takes them before the field sees them).
//! Preferences › Design has a setting for the arrows (`step_values`: buttons in the field, and
//! Up/Down in expression fields) and one for the wheel (`step_values_wheel`, with
//! `wheel_focused_only` for its reach), both off by default. With the arrows off, a focused
//! DragValue field still handles unmodified Up/Down itself.

use crate::prefs::FineStepKey;
use egui::{Event, Key, Modifiers, MouseWheelUnit};
use solidcraft_display_units::typed;

/// Which value fields the mouse wheel steps.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Wheel {
    #[default]
    Off,
    OnHover,
    FocusedOnly,
}

impl Wheel {
    /// Whether the wheel steps a field under the pointer.
    fn steps(self, focused: bool) -> bool {
        self == Self::OnHover || (self == Self::FocusedOnly && focused)
    }
}

/// How value fields step this frame. The default steps nothing.
#[derive(Clone, Copy, Default)]
struct Stepping {
    /// The arrow buttons, and Up/Down in the focused field.
    arrows: bool,
    wheel: Wheel,
}

fn focused_field(ctx: &egui::Context) -> Option<egui::Id> {
    if ctx.input(|i| i.focused) { ctx.memory(|m| m.focused()) } else { None }
}

fn settings_id() -> egui::Id {
    egui::Id::unique("value_step_enabled")
}

/// Set this frame's stepping from the preferences (the app calls this every frame).
/// `focused_only` narrows the wheel and means nothing while `wheel` is off.
pub(crate) fn configure(ctx: &egui::Context, arrows: bool, wheel: bool, focused_only: bool) {
    let wheel = match (wheel, focused_only) {
        (false, _) => Wheel::Off,
        (true, false) => Wheel::OnHover,
        (true, true) => Wheel::FocusedOnly,
    };
    ctx.data_mut(|d| d.insert_temp(settings_id(), Stepping { arrows, wheel }));
}

fn stepping(ctx: &egui::Context) -> Stepping {
    ctx.data(|d| d.get_temp(settings_id()).unwrap_or_default())
}

/// Whether SolidCraft adds arrow buttons and handles Up/Down this frame.
pub(crate) fn enabled(ctx: &egui::Context) -> bool {
    stepping(ctx).arrows
}

/// Whether the wheel steps only the field with the keyboard this frame.
pub(crate) fn focused_only(ctx: &egui::Context) -> bool {
    stepping(ctx).wheel == Wheel::FocusedOnly
}

/// Keep a floating field under the pointer only while the wheel can step it.
pub(crate) fn holds_box(ctx: &egui::Context, id: egui::Id) -> bool {
    stepping(ctx).wheel.steps(focused_field(ctx) == Some(id))
}

/// The key the preferences choose for fine steps (`fine_step_key`), kept for the frame.
fn fine_key_id() -> egui::Id {
    egui::Id::unique("value_step_fine_key")
}

pub(crate) fn set_fine_key(ctx: &egui::Context, key: FineStepKey) {
    ctx.data_mut(|d| d.insert_temp(fine_key_id(), key));
}

pub(crate) fn fine_key(ctx: &egui::Context) -> FineStepKey {
    ctx.data(|d| d.get_temp(fine_key_id()).unwrap_or_default())
}

/// The step in tenths a click on a step arrow makes with the keys held now, `None` where they make
/// none. Never call it from inside `ui.input`, which holds the context this reads.
pub(crate) fn click_tenths(ctx: &egui::Context) -> Option<i64> {
    let fine = fine_key(ctx);
    ctx.input(|i| tenths_for(i.modifiers, fine))
}

fn step_buttons_id() -> egui::Id {
    egui::Id::unique("value_step_buttons")
}

/// A step arrow drawn at `rect`: with Ctrl for fine steps, Ctrl and a click there is a step.
pub(crate) fn note_step_button(ctx: &egui::Context, rect: egui::Rect) {
    if fine_key(ctx) == FineStepKey::Ctrl {
        note(ctx, step_buttons_id(), (egui::Id::NULL, rect));
    }
}

/// The step arrows of the frame drawn last on which Ctrl and a click is a fine step, so macOS's
/// Control+click must not open the context menu there (`control_click`).
pub(crate) fn control_click_steps(ctx: &egui::Context) -> Vec<egui::Rect> {
    let last = ctx.cumulative_frame_nr().saturating_sub(1);
    let noted = ctx.data(|d| d.get_temp::<WheelTargets>(step_buttons_id())).unwrap_or_default();
    if noted.cur_frame >= last { noted.cur.into_iter().map(|(_, rect)| rect).collect() } else { Vec::new() }
}

/// Most wheel notches one frame may add, so a runaway or hostile delta can't fling the value.
const MAX_NOTCHES: f32 = 100.0;

#[derive(Clone, Default)]
struct WheelTargets {
    cur_frame: u64,
    cur: Vec<(egui::Id, egui::Rect)>,
    prev_frame: u64,
    prev: Vec<(egui::Id, egui::Rect)>,
}

fn wheel_targets_id() -> egui::Id {
    egui::Id::unique("value_step_wheel_targets")
}

pub(crate) fn note_wheel_target(ctx: &egui::Context, id: egui::Id, rect: egui::Rect) {
    note(ctx, wheel_targets_id(), (id, rect));
}

fn note(ctx: &egui::Context, kept: egui::Id, target: (egui::Id, egui::Rect)) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| {
        let targets = d.get_temp_mut_or_default::<WheelTargets>(kept);
        if targets.cur_frame != frame {
            targets.prev_frame = targets.cur_frame;
            targets.prev = std::mem::take(&mut targets.cur);
            targets.cur_frame = frame;
        }
        targets.cur.push(target);
    });
}

/// Whether `pos` lies inside a wheel-eligible value field drawn this frame or the previous frame
/// (so canvas navigation does not steal wheel input over steppable fields, while labels and
/// non-literal expressions still allow navigation).
pub(crate) fn covers_wheel_target(ctx: &egui::Context, pos: egui::Pos2) -> bool {
    let wheel = stepping(ctx).wheel;
    if wheel == Wheel::Off {
        return false;
    }
    // Navigation can run before the field is drawn. Check current focus even for the previous frame's rect.
    let focused = focused_field(ctx);
    let covers = |(id, rect): &(egui::Id, egui::Rect)| rect.contains(pos) && wheel.steps(Some(*id) == focused);
    let frame = ctx.cumulative_frame_nr();
    ctx.data(|d| {
        let Some(targets) = d.get_temp::<WheelTargets>(wheel_targets_id()) else { return false };
        let in_cur = (targets.cur_frame == frame || targets.cur_frame.saturating_add(1) == frame) && targets.cur.iter().any(covers);
        let in_prev = targets.prev_frame.saturating_add(1) == frame && targets.prev.iter().any(covers);
        in_cur || in_prev
    })
}

fn consume_tenths(ui: &egui::Ui, id: egui::Id, mode: Stepping, focused: bool, hovered: bool) -> i64 {
    let wheel_key = id.with("value_step_wheel");
    let allow_keys = mode.arrows && focused;
    let fine = fine_key(ui.ctx());
    let mut tenths = if allow_keys { ui.input(|i| key_tenths(i, fine)) } else { 0 };
    if hovered && mode.wheel.steps(focused) {
        tenths = tenths.saturating_add(wheel_tenths(ui, wheel_key));
        crate::navigation::claim_wheel(ui.ctx());
    } else {
        // Never carry a partial trackpad notch into the next edit.
        ui.data_mut(|d| d.remove::<f32>(wheel_key));
    }
    if tenths != 0 && allow_keys {
        ui.ctx().input_mut(|i| {
            i.events.retain(
                |e| !matches!(e, Event::Key { key: Key::ArrowUp | Key::ArrowDown, pressed: true, modifiers, .. } if tenths_for(*modifiers, fine).is_some()),
            );
        });
    }
    tenths
}

/// Step the number in `text` for this frame's Up/Down presses (while focused) and wheel input
/// over the field, each as its own Design preference says. Returns whether the text
/// changed; when focused, the whole new text is selected, so typing replaces it, as after a pick.
pub(crate) fn step(ui: &egui::Ui, resp: &egui::Response, text: &mut String) -> bool {
    let mode = if ui.is_enabled() && plain(&typed(text)).is_some() { stepping(ui.ctx()) } else { Stepping::default() };
    if mode.wheel != Wheel::Off {
        note_wheel_target(ui.ctx(), resp.id, resp.rect);
    }
    let focused = resp.has_focus();
    let tenths = consume_tenths(ui, resp.id, mode, focused, resp.hovered());
    if tenths == 0 {
        return false;
    }
    let Some(new) = stepped(text, tenths) else { return false };
    *text = new;
    if focused {
        let n = text.chars().count();
        let mut state = egui::TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
        state.store(ui.ctx(), resp.id);
    }
    // The field was drawn with the old text this frame.
    ui.ctx().request_repaint();
    true
}

/// Up and down arrows at the right edge of a value field holding a plain number, while their
/// setting is on (#6477): a click steps the number as Up or Down does, ten with Shift, a tenth with
/// Alt, keeping its unit and decimal mark. They show only while the pointer is over the field or
/// the field has the focus, so a dialog at rest looks as before. An expression, an empty field, a
/// disabled one, one too narrow to spare the column or one whose editor did not keep the column
/// clear of its text (a table cell, a value typed on the canvas) shows none. The arrows take no
/// keyboard focus: Up and Down in the field step it. Each field's arrows take ids under the field's
/// own id, so two fields of one row never share them. Returns whether the text changed.
pub(crate) fn arrows(ui: &mut egui::Ui, resp: &egui::Response, text: &mut String) -> bool {
    let width = column_width();
    if !enabled(ui.ctx())
        || !ui.is_enabled()
        || plain(&typed(text)).is_none()
        || resp.rect.width() < 4.0 * width
        || crate::ui_kit::has_own_arrows(ui.ctx(), resp.id)
        || !crate::ui_kit::keeps_step_column(ui.ctx(), resp.id)
    {
        return false;
    }
    if !(resp.has_focus() || ui.rect_contains_pointer(resp.rect)) {
        return false;
    }
    // Modifiers with no step (Cmd, two keys at once, Ctrl unless it makes fine steps) leave the value as Up and Down do, and the
    // arrows' accessible name says the step a click makes now.
    let tenths = click_tenths(ui.ctx());
    note_step_button(ui.ctx(), egui::Rect::from_min_max(egui::pos2(resp.rect.right() - width, resp.rect.top()), resp.rect.max));
    let step = match tenths {
        Some(100) => "10",
        Some(1) => "0.1",
        _ => "1",
    };
    let row = crate::ui_kit::row_label(ui).to_owned();
    let now = text.as_str();
    // A child that takes no room in the row, so the dialog keeps its layout as they come and go.
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(resp.id).max_rect(resp.rect));
    let new = crate::ui_kit::pointer_step_arrows(&mut child, resp.rect, width, &row, step, |delta| {
        tenths.and_then(|t| stepped(now, delta.saturating_mul(t)))
    });
    let Some(new) = new else {
        return false;
    };
    *text = new;
    // The click on the arrow took the keyboard from the field: it goes back, so Up, Down and
    // typing go on in the field the arrow stepped.
    ui.memory_mut(|m| m.request_focus(resp.id));
    ui.ctx().request_repaint();
    true
}

/// The width of the arrows' column, which a value field keeps clear while they are on.
pub(crate) fn column_width() -> f32 {
    (solidcraft_theme::Tokens::get().control_height * 0.75).round()
}

/// This frame's step count (one per press/notch, ten with Shift, a tenth with Alt) for a
/// drag-or-type number field (`DragValue`): Up/Down while it has the keyboard and the wheel over
/// it, each as its own Design preference says. Handled arrow events are consumed so `DragValue`
/// does not also apply its own drag speed, and the wheel is claimed so nothing under the field
/// moves.
pub(crate) fn numeric_delta(ui: &egui::Ui, id: egui::Id, hovered: bool) -> f64 {
    let mode = if ui.is_enabled() { stepping(ui.ctx()) } else { Stepping::default() };
    let focused = focused_field(ui.ctx()) == Some(id);
    let tenths = consume_tenths(ui, id, mode, focused, hovered);
    if tenths == 0 {
        return 0.0;
    }
    ui.ctx().request_repaint();
    tenths as f64 / 10.0
}

/// One step in tenths for these modifiers: 10 (one), 1 with the key `fine` names, 100 with Shift,
/// or with Alt where Shift makes the fine steps. `None` with any other key held, which keeps its
/// own meaning (Ctrl and Cmd: the text cursor's Up/Down, the wheel's zoom).
fn tenths_for(m: Modifiers, fine: FineStepKey) -> Option<i64> {
    // Off a Mac `command` is Ctrl itself.
    let (tenth, ten, other) = match fine {
        FineStepKey::Alt => (m.alt, m.shift, m.ctrl || m.command),
        FineStepKey::Shift => (m.shift, m.alt, m.ctrl || m.command),
        FineStepKey::Ctrl => (m.ctrl, m.shift, m.alt || (m.command && !m.ctrl)),
    };
    match (tenth, ten) {
        _ if other || m.mac_cmd => None,
        (false, false) => Some(10),
        (false, true) => Some(100),
        (true, false) => Some(1),
        (true, true) => None,
    }
}

/// This frame's Up/Down presses, key repeats included, in signed tenths.
pub(crate) fn key_tenths(i: &egui::InputState, fine: FineStepKey) -> i64 {
    i.events
        .iter()
        .filter_map(|e| match e {
            Event::Key { key: Key::ArrowUp, pressed: true, modifiers, .. } => tenths_for(*modifiers, fine),
            Event::Key { key: Key::ArrowDown, pressed: true, modifiers, .. } => tenths_for(*modifiers, fine).map(|t| -t),
            _ => None,
        })
        .fold(0, i64::saturating_add)
}

/// This frame's wheel notches over the field in signed tenths. Scrolling up steps up. A mouse
/// wheel reports lines (a notch each); a trackpad reports points, which add up across frames in
/// `key` until they make a notch (a line's worth, `line_scroll_speed`).
pub(crate) fn wheel_tenths(ui: &egui::Ui, key: egui::Id) -> i64 {
    let speed = ui.ctx().options(|o| o.input_options.line_scroll_speed).max(1.0);
    let mut pending = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
    let mut out = 0i64;
    let fine = fine_key(ui.ctx());
    ui.input(|i| {
        for e in &i.events {
            let Event::MouseWheel { unit, delta, modifiers, .. } = e else { continue };
            let Some(t) = tenths_for(*modifiers, fine) else { continue };
            // macOS turns Shift+wheel into sideways scrolling.
            let d = if delta.y == 0.0 && modifiers.shift { delta.x } else { delta.y };
            let notches = match unit {
                MouseWheelUnit::Point => d / speed,
                MouseWheelUnit::Line | MouseWheelUnit::Page => d,
            };
            if !notches.is_finite() {
                continue;
            }
            pending = (pending + notches).clamp(-MAX_NOTCHES, MAX_NOTCHES);
            let whole = pending.trunc();
            pending -= whole;
            out = out.saturating_add((whole as i64).saturating_mul(t));
        }
    });
    ui.data_mut(|d| d.insert_temp(key, pending));
    out
}

/// A plain number in a field's text: where the number is, its value, its decimal places and
/// decimal mark.
struct Plain {
    start: usize,
    end: usize,
    value: f64,
    places: usize,
    comma: bool,
}

/// `text`, its minus signs already `-` ([`typed`]), as a plain number: an optional sign, digits
/// with at most one decimal mark (a point, or a comma as expressions read it: `2,5 mm`), and at
/// most a unit after it (one `expr::unit_info` knows, or an inch or foot mark); `None` for
/// anything else.
fn plain(text: &str) -> Option<Plain> {
    let start = text.len() - text.trim_start().len();
    let body = text.get(start..)?;
    let (mut len, mut digits, mut places, mut mark) = (0, 0, 0, None);
    for (i, c) in body.char_indices() {
        match c {
            '+' | '-' if i == 0 => {}
            '0'..='9' => {
                digits += 1;
                places += usize::from(mark.is_some());
            }
            '.' if mark.is_none() => mark = Some(c),
            ',' if mark.is_none() && digits > 0 => mark = Some(c),
            _ => break,
        }
        len = i + c.len_utf8();
    }
    let unit = body.get(len..)?.trim();
    let unit_ok = unit.is_empty() || matches!(unit, "\"" | "″" | "'" | "′") || solidcraft_engine::doc::expr::unit_info(unit).is_some();
    // A comma reads as a decimal mark only between digits.
    if digits == 0 || !unit_ok || (mark == Some(',') && places == 0) {
        return None;
    }
    let value = body.get(..len)?.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some(Plain { start, end: start + len, value, places, comma: mark == Some(',') })
}

/// `text` with its plain number moved by `tenths` tenths, in the places it was written with (one
/// more for a tenth step on a whole number): "20 mm" up one is "21 mm", "2.5" up a tenth "2.6".
/// `None` when `text` is not a plain number.
fn stepped(text: &str, tenths: i64) -> Option<String> {
    let text = typed(text);
    let p = plain(&text)?;
    let places = p.places.max(usize::from(tenths % 10 != 0));
    rewritten(&text, &p, p.value + tenths as f64 / 10.0, places)
}

/// `text` with its plain number moved by what `by` answers for the unit it is written in (the
/// text after the number, empty for none): an amount and the decimal places it needs, written
/// with at least the places the number had (`dim_view::window` steps by a length or an angle
/// this way). `None` when `text` is not a plain number or `by` has no answer.
pub(crate) fn shifted(text: &str, by: impl FnOnce(&str) -> Option<(f64, usize)>) -> Option<String> {
    let text = typed(text);
    let p = plain(&text)?;
    let (amount, places) = by(text.get(p.end..)?.trim())?;
    rewritten(&text, &p, p.value + amount, places.max(p.places))
}

/// `text` with its plain number `p` replaced by `v` written with `places` decimals, in the decimal
/// mark it had.
fn rewritten(text: &str, p: &Plain, v: f64, places: usize) -> Option<String> {
    if !v.is_finite() {
        return None;
    }
    let mut number = format!("{v:.places$}");
    // A step to zero from below reads "0", not "-0".
    if let Some(magnitude) = number.strip_prefix('-')
        && magnitude.chars().all(|c| c == '0' || c == '.')
    {
        number = magnitude.to_string();
    }
    if p.comma {
        number = number.replace('.', ",");
    }
    Some(format!("{}{number}{}", text.get(..p.start)?, text.get(p.end..)?))
}

#[cfg(test)]
#[path = "value_step_tests.rs"]
mod tests;
