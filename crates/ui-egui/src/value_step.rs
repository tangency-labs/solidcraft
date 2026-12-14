//! Up/Down and the mouse wheel step the number in a focused value field (#2320): one per press
//! or wheel notch, ten with Shift, a tenth with Alt. Only a plain number steps, alone or with a
//! unit after it ("20", "20 mm", "2,5 mm", "45 deg", `3"`), and it keeps the unit and the decimal
//! mark it is written with; anything else (an expression such as `width / 2`, an empty field) is
//! left as typed, and Up/Down move its text cursor as before. Every expression field gets this
//! through `params_dialog::complete`, after its completions: while the completion list is open it
//! keeps the arrows (`expression_complete::begin_frame` takes them before the field sees them).
//! It is a preference (Preferences › Design, `step_values`), off by default: off, the fields
//! behave as before.

use egui::{Event, Key, Modifiers, MouseWheelUnit};

fn enabled_id() -> egui::Id {
    egui::Id::unique("value_step_enabled")
}

fn hover_enabled_id() -> egui::Id {
    egui::Id::unique("value_step_hover_enabled")
}

fn increment_id() -> egui::Id {
    egui::Id::unique("value_step_increment")
}

/// Turn stepping on or off for this frame, from the preference (the app calls this every frame).
pub(crate) fn set_enabled(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(enabled_id(), on));
}

/// Whether value fields step this frame.
pub(crate) fn enabled(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(enabled_id())).unwrap_or(false)
}

/// Turn hover-only wheel stepping on or off for this frame, from the preference.
pub(crate) fn set_hover_enabled(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(hover_enabled_id(), on));
}

/// Whether hovering a value field without focus steps it on the mouse wheel.
pub(crate) fn hover_enabled(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(hover_enabled_id())).unwrap_or(false)
}

/// Whether the mouse wheel may step a value field this frame (either focused or on hover).
pub(crate) fn wheel_enabled(ctx: &egui::Context) -> bool {
    enabled(ctx) || hover_enabled(ctx)
}

/// Set the step increment for plain-number value fields this frame, from the preference.
pub(crate) fn set_increment(ctx: &egui::Context, increment: f64) {
    ctx.data_mut(|d| d.insert_temp(increment_id(), increment));
}

/// The step increment for plain-number value fields this frame (defaults to 1.0 if unset or invalid).
pub(crate) fn increment(ctx: &egui::Context) -> f64 {
    ctx.data(|d| d.get_temp::<f64>(increment_id())).filter(|v| v.is_finite() && crate::prefs::VALUE_STEP_INCREMENT.contains(v)).unwrap_or(1.0)
}

/// Most wheel notches one frame may add, so a runaway or hostile delta can't fling the value.
const MAX_NOTCHES: f32 = 100.0;

#[derive(Clone, Default)]
struct WheelTargets {
    cur_frame: u64,
    cur: Vec<egui::Rect>,
    prev_frame: u64,
    prev: Vec<egui::Rect>,
}

fn wheel_targets_id() -> egui::Id {
    egui::Id::unique("value_step_wheel_targets")
}

fn note_wheel_target(ctx: &egui::Context, rect: egui::Rect) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| {
        let targets = d.get_temp_mut_or_default::<WheelTargets>(wheel_targets_id());
        if targets.cur_frame != frame {
            targets.prev_frame = targets.cur_frame;
            targets.prev = std::mem::take(&mut targets.cur);
            targets.cur_frame = frame;
        }
        targets.cur.push(rect);
    });
}

/// Whether `pos` lies inside a wheel-eligible value field drawn this frame or the previous frame
/// (so canvas navigation does not steal wheel input over steppable fields, while labels and
/// non-literal expressions still allow navigation).
pub(crate) fn covers_wheel_target(ctx: &egui::Context, pos: egui::Pos2) -> bool {
    if !wheel_enabled(ctx) {
        return false;
    }
    let frame = ctx.cumulative_frame_nr();
    ctx.data(|d| {
        let Some(targets) = d.get_temp::<WheelTargets>(wheel_targets_id()) else { return false };
        let in_cur = (targets.cur_frame == frame || targets.cur_frame.saturating_add(1) == frame) && targets.cur.iter().any(|r| r.contains(pos));
        let in_prev = targets.prev_frame.saturating_add(1) == frame && targets.prev.iter().any(|r| r.contains(pos));
        in_cur || in_prev
    })
}

fn consume_tenths(ui: &egui::Ui, wheel_key: egui::Id, allow_keys: bool, allow_wheel: bool) -> i64 {
    let mut tenths = if allow_keys { ui.input(key_tenths) } else { 0 };
    if allow_wheel {
        tenths = tenths.saturating_add(wheel_tenths(ui, wheel_key));
        crate::navigation::claim_wheel(ui.ctx());
    }
    if tenths != 0 && allow_keys {
        ui.ctx().input_mut(|i| {
            i.events.retain(
                |e| !matches!(e, Event::Key { key: Key::ArrowUp | Key::ArrowDown, pressed: true, modifiers, .. } if tenths_for(*modifiers).is_some()),
            );
        });
    }
    tenths
}

/// Step the number in `text` for this frame's Up/Down presses (while focused and `step_values` is
/// on) and wheel input (while hovered and either `step_values_on_hover` is on or the field is
/// focused with `step_values` on). Returns whether the text changed; when focused, the whole new
/// text is selected, so typing replaces it, as after a pick.
pub(crate) fn step(ui: &egui::Ui, resp: &egui::Response, text: &mut String) -> bool {
    let wheel_key = resp.id.with("value_step_wheel");
    let hovered = ui.is_enabled() && resp.hovered();
    if !hovered {
        ui.data_mut(|d| d.remove::<f32>(wheel_key));
    }
    let focused = resp.has_focus();
    let plain_number = plain(text).is_some();
    if ui.is_enabled() && plain_number && (hover_enabled(ui.ctx()) || (enabled(ui.ctx()) && focused)) {
        note_wheel_target(ui.ctx(), resp.rect);
    }
    let allow_keys = ui.is_enabled() && enabled(ui.ctx()) && focused;
    let allow_wheel = hovered && (hover_enabled(ui.ctx()) || (enabled(ui.ctx()) && focused));
    if (!allow_keys && !allow_wheel) || !plain_number {
        return false;
    }
    let tenths = consume_tenths(ui, wheel_key, allow_keys, allow_wheel);
    if tenths == 0 {
        return false;
    }
    let Some(new) = stepped_by(text, tenths, increment(ui.ctx())) else { return false };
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

/// This frame's step delta (in written units, scaled by [`increment`]) for a drag-or-type number
/// field (`DragValue`), covering both focused arrow/wheel stepping (`step_values`) and hovered
/// wheel stepping (`step_values_on_hover`). Handled arrow events are consumed so `DragValue` does
/// not also apply its own drag speed, and the wheel is claimed so nothing under the field moves.
pub(crate) fn numeric_delta(ui: &egui::Ui, id: egui::Id, hovered: bool) -> f64 {
    let wheel_key = id.with("value_step_wheel");
    if !ui.is_enabled() || !hovered {
        ui.data_mut(|d| d.remove::<f32>(wheel_key));
    }
    let focused = ui.memory(|m| m.has_focus(id));
    let allow_keys = ui.is_enabled() && enabled(ui.ctx()) && focused;
    let allow_wheel = ui.is_enabled() && hovered && (hover_enabled(ui.ctx()) || (enabled(ui.ctx()) && focused));
    if !allow_keys && !allow_wheel {
        return 0.0;
    }
    let tenths = consume_tenths(ui, wheel_key, allow_keys, allow_wheel);
    if tenths == 0 {
        return 0.0;
    }
    ui.ctx().request_repaint();
    (tenths as f64 / 10.0) * increment(ui.ctx())
}

/// One step in tenths for these modifiers: 10 (one), 100 with Shift, 1 with Alt. `None` with Ctrl
/// or Cmd held, which keep their own meaning (the text cursor's Up/Down, the wheel's zoom).
fn tenths_for(m: Modifiers) -> Option<i64> {
    if m.ctrl || m.command || m.mac_cmd {
        return None;
    }
    match (m.shift, m.alt) {
        (false, false) => Some(10),
        (true, false) => Some(100),
        (false, true) => Some(1),
        (true, true) => None,
    }
}

/// This frame's Up/Down presses, key repeats included, in signed tenths.
pub(crate) fn key_tenths(i: &egui::InputState) -> i64 {
    i.events
        .iter()
        .filter_map(|e| match e {
            Event::Key { key: Key::ArrowUp, pressed: true, modifiers, .. } => tenths_for(*modifiers),
            Event::Key { key: Key::ArrowDown, pressed: true, modifiers, .. } => tenths_for(*modifiers).map(|t| -t),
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
    ui.input(|i| {
        for e in &i.events {
            let Event::MouseWheel { unit, delta, modifiers, .. } = e else { continue };
            let Some(t) = tenths_for(*modifiers) else { continue };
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

/// `text` as a plain number: an optional sign, digits with at most one decimal mark (a point, or
/// a comma as expressions read it: `2,5 mm`), and at most a unit after it (one `expr::unit_info`
/// knows, or an inch or foot mark); `None` for anything else.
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

/// The fewest decimal places, at most six, that write `amount` as it is.
fn places(amount: f64) -> usize {
    const POW10: [f64; 6] = [1.0, 10.0, 100.0, 1_000.0, 10_000.0, 100_000.0];
    let a = amount.abs();
    POW10.iter().position(|&scale| ((a * scale).round() / scale - a).abs() <= a * 1e-9).unwrap_or(6)
}

/// `text` with its plain number moved by `tenths` tenths of `increment`, preserving at least its
/// existing decimal places (and adding as many as `delta` needs). `None` when `text` is not a
/// plain number or `increment` is invalid.
pub(crate) fn stepped_by(text: &str, tenths: i64, increment: f64) -> Option<String> {
    if !increment.is_finite() || increment <= 0.0 {
        return None;
    }
    let p = plain(text)?;
    let delta = (tenths as f64 / 10.0) * increment;
    let places = places(delta).max(p.places);
    rewritten(text, &p, p.value + delta, places)
}

/// `text` with its plain number moved by `tenths` tenths, in the places it was written with (one
/// more for a tenth step on a whole number): "20 mm" up one is "21 mm", "2.5" up a tenth "2.6".
/// `None` when `text` is not a plain number.
#[cfg(test)]
fn stepped(text: &str, tenths: i64) -> Option<String> {
    stepped_by(text, tenths, 1.0)
}

/// `text` with its plain number moved by what `by` answers for the unit it is written in (the
/// text after the number, empty for none): an amount and the decimal places it needs, written
/// with at least the places the number had (`dim_view::window` steps by a length or an angle
/// this way). `None` when `text` is not a plain number or `by` has no answer.
pub(crate) fn shifted(text: &str, by: impl FnOnce(&str) -> Option<(f64, usize)>) -> Option<String> {
    let p = plain(text)?;
    let (amount, places) = by(text.get(p.end..)?.trim())?;
    rewritten(text, &p, p.value + amount, places.max(p.places))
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
